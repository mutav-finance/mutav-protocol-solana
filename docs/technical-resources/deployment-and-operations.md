# Deployment and operations

How the `mutav` program is deployed to devnet, how the deployment is verified, how it is upgraded, and how the reserve is run day to day. The program is live on devnet as [`GhPkq95RkY7PrJLsv74X73s6ozcwf6JqJtjFouqQeZbV`](https://explorer.solana.com/address/GhPkq95RkY7PrJLsv74X73s6ozcwf6JqJtjFouqQeZbV?cluster=devnet), a test deploy of layout v1 that runs the pilot demo reserve; this page describes the flow and its guards.

## Environments

| Environment | Purpose | How it is deployed |
|---|---|---|
| Localnet | Rehearsal and end-to-end tests | `scripts/devnet/dry-run.ts` against a throwaway `solana-test-validator`. A throwaway in-memory key stands in for the Squads vault. |
| Devnet | The hackathon release, demonstrated by hand | `scripts/devnet/*` with every guard below. Proposals go through two Squads v4 multisigs. |
| Real pilot and mainnet | Capped pilot with real guarantees | Not by the devnet scripts. Through the release workflow (`.github/workflows/release.yml`) and the upgrade runbook in [spec §14.5](../spec.md#145-upgrade-runbook), after an independent audit. |

### The `short-delays` build (localnet and devnet only)

Localnet and devnet test builds enable the `mutav` cargo feature `short-delays`. It shortens three program delays to 60 s, and nothing else:

| Delay | Constant | Default build | `short-delays` build |
|---|---|---|---|
| Config delay (ADR 0038 d7): program floor, and the value `initialize_protocol` writes | `MIN_CONFIG_DELAY_SECS`, `DEFAULT_CONFIG_DELAY_SECS` | 24 h, 48 h | 60 s, 60 s |
| Destination delay (ADR 0034 decision 7) | `DESTINATION_DELAY_SECS` | 48 h | 60 s |
| Admin handover delay (ADR 0020, ADR 0034 decision 7) | `ADMIN_HANDOVER_DELAY_SECS` | 24 h | 60 s |

So a seeded localnet, the local rehearsal and a devnet round can activate a loosening, install the compliance account and promote in minutes instead of days (the last two rows: founder decision, 2026-12-15). Every other delay (the 72 h handover window, cover adjustments, claims tail, Squads time locks) is the same in both builds. **A `short-delays` build must never be deployed outside localnet and devnet.**

```bash
anchor build --ignore-keys -p mutav -- --features short-delays          # localnet: app/scripts, the Playwright smoke, dry-run.ts
solana-verify build -- --features short-delays                           # devnet: the hash passed to deploy.ts --expected-hash
anchor build --ignore-keys                                               # the default build: what cargo test -p mutav-tests loads
```

- `-p mutav` is needed with `anchor build`: the feature exists only in `mutav`, and `mutav-adapter-mock` refuses it.
- **Devnet runs the `short-delays` build** (decided once, audit #5 S-R4-6): `configDelaySecs` is 60 in `devnet.example.json` and `governance/expected-state.devnet.json`. The pilot and mainnet build never enables it. The release workflow's `features` input is `default` unless a devnet release asks for `short-delays`, and any other cluster refuses it. The executable hash is the gate: `verify-proposal` compares the buffer with the intent's `expectedHash` and your own reproduced build; the build-flavour marker below is a second check beside it. A deploy off localnet and devnet must hold `config_delay_secs ≥ 86,400` (`verify.ts`, audit #5 D-P2-1).
- The release workflow builds the default features unless told otherwise. A `short-delays` binary hashes differently from the default one, so `solana-verify get-program-hash` tells them apart, and `ProtocolConfig.config_delay_secs` reads 60 on a `short-delays` deploy. The destination and admin handover delays are compile-time constants with no field on chain: the executable hash and the build-flavour marker show which build set them.
- **The binary says what it is (#188).** A `short-delays` build embeds the string `MUTAV_BUILD_FLAVOUR=short-delays` (a static in `programs/mutav/src/lib.rs` that no instruction reads); the default build holds no such bytes, and CI checks that. Every tool that takes a binary scans for the string and refuses it outside localnet and devnet: `deploy.ts` (the `.so`, by the cluster the genesis hash proved), `upgrade-proposal.ts` and `verify-proposal` (the buffer), `verify.ts` and the governance watch (the deployed ProgramData), and the release workflow (the artifact must be the flavour its `features` input asked for, and a marked one goes to devnet only, from a `ref` ending in `-devnet`, so its `mutav.so` is never attached to another release). The scan of ProgramData is what detects an upgrade to a `short-delays` build: an upgrade leaves `config_delay_secs` as it was, so that field cannot show it, and the program has no instruction that reports its compiled delays (adding one was not worth its audit cost when the deployed bytes already say it). The scan is a check of its own beside the hash comparison, not a replacement: it catches the wrong build, not a forged one. The allowed clusters are a list (localnet, devnet), so a cluster added later is refused until it is named; no tool accepts mainnet yet.
- Both builds write `target/deploy/mutav.so`. The Rust suite tests the 24 h default, so rebuild without the feature before `cargo test -p mutav-tests` (a `short-delays` binary fails `gate_limits` on the default delay). `cargo test -p mutav --lib` checks the default constants and `cargo test -p mutav --lib --features short-delays` the 60 s ones; CI runs both.
- The app's seed refuses a binary whose `config_delay_secs` is above 60 s and names the build command.

## Keys and custody

The scripts compose instructions and never open a key file, with one exception: `deploy.ts` passes keypair **paths** to the Solana CLI.

| Key | Where it lives | Notes |
|---|---|---|
| Program keypair | Outside the repo, for example `~/.config/solana/mutav/` | Holds the declared program ID. Only used by the CLI at deploy. |
| Deployer (payer) | Outside the repo, mode `600` | Temporary upgrade authority during the first deploy. `deploy.ts` refuses a file readable by group or other. |
| Admin multisig members | Their own wallets | Devnet: two wallets standing in for the founders. Hardware wallets before real money. |
| Operator | A devnet test key generated before the deploy and kept outside the repo, for example under `~/.config/solana/mutav/` (mode `600`) | Imported into a browser wallet for the operator console. Later a KMS-backed key in the MUTAV platform. |
| Pauser | Generated at deploy, separate key | |
| Guardian | A separate key held by a founder | Devnet starts with 1, set after `initialize` with a `set_guardians` proposal. |

Keypair files are gitignored and refused if found in the repo. The client, the scripts and the app contain no signing code; a CI check enforces it.

## The deploy config

Copy [`scripts/devnet/devnet.example.json`](../../scripts/devnet/devnet.example.json) to a path outside the repo and fill every `<FILL: …>`. It names addresses only, never keys.

| Section | Contents |
|---|---|
| Cluster and program | `cluster: "devnet"`, `programId`, `reserveMint`, `reserveTokenProgram` |
| `squads` | Admin multisig: address, vault index, exact members, threshold 2, time-lock floor 300 s |
| `upgradeSquads` | Upgrade multisig: same members, threshold 2, time-lock floor 3,600 s |
| Roles and accounts | `admin` and `upgradeAuthority` (the two vaults), `operator`, `pauser`, `mutavCapitalWallet`, `treasuryAccount`, `paymentsAccount`. Guardians are not in the config: the admin sets them with `set_guardians` after `initialize`. |
| Parameters | `coverageRatioBps` 2,500, `feeTakeBps` 2,000, `caps` per [ADR 0028](../decisions/0028-pilot-parameters.md): `maxTvl` R$1M, `maxCoverPerGuarantee` R$120k, `maxClaimPerCall` R$15k, `maxClaimPerPeriod` R$20k, `minRequest` R$1k, `maxRequest` R$100k, `maxNavMoveBps` 10,000, `stressBuffer` R$19k; `maxNewCoverPerPeriod` R$1.35M per 31 days (ADR 0038 d2, founder decision 2026-12-08), required: `init_reserve` has no field for it, so `init.ts --step reserve` adds a `set_reserve_config` of it to the same proposal (a tightening from 0, applied at once). `maxQueueWaitSecs` and `maxReinstateAge` are optional and default to 0. There is no price section and no dust threshold: the R$10 dust threshold is a runbook value. |
| `allowlist` | The capital wallet and any devnet capital-provider wallets |

Values without `<FILL>` are the locked devnet values. `verify.ts` checks them on-chain. See [Configuration and reference](configuration-and-reference.md#devnet-parameters).

## Deploy flow

```mermaid
sequenceDiagram
  autonumber
  participant Dev as Deployer (CLI)
  participant Chain as Devnet
  participant Up as Upgrade multisig
  participant Ad as Admin multisig
  participant Keys as Proposed role keys
  Dev->>Dev: dry-run.ts on a local validator
  Dev->>Chain: deploy.ts: guards, program deploy
  Dev->>Chain: set upgrade authority to the upgrade vault
  Dev->>Up: init.ts --step protocol: initialize proposal
  Up->>Chain: execute after 1 h time lock
  Dev->>Ad: init.ts --step product, then --step reserve (sandbox)
  Dev->>Ad: allowlist.ts: set_allowlist_root proposal
  Dev->>Ad: roles.ts: roles and set_guardians proposals
  Ad->>Chain: execute after 5 min time lock
  Keys->>Chain: accept_role, if roles were proposed
  Dev->>Ad: destinations.ts (compliance): propose_destination(4)
  Ad->>Chain: execute; wait the destination delay (60 s on devnet, 48 h in the default build)
  Dev->>Chain: destinations.ts --activate (anyone)
  Dev->>Ad: init.ts --step promote (runs the sandbox verify first)
  Dev->>Ad: caps.ts: caps out of the sandbox
  Dev->>Chain: verify.ts: read-only checks
```

| Step | Command | What it does |
|---|---|---|
| 0. Rehearse | `anchor build --ignore-keys -p mutav -- --features short-delays`, then `bun scripts/devnet/dry-run.ts --program-keypair <path>` | Full flow on a throwaway local validator, plus one allowlisted `request_deposit` that proves the root and proofs match the program. It runs init.ts's real promote step twice, as a devnet config with one guardian: refused before the roles, the guardian and the root, passing after them (audit #5 S-R4-5). Before the second run it proposes the compliance account (`propose_destination(4)`, a never-funded wallet) and asserts that activation is not yet composable and that promote is refused on `compliance_account`; then it waits the 60 s destination delay on the validator's clock, activates the account and promotes with it, as the devnet runbook does. It needs the `short-delays` build and refuses the default one, whose 48 h delay cannot pass on a local validator; rebuild without the feature before the Rust suite. The validator always stops and its temp dir is deleted. |
| 1. Deploy | `bun scripts/devnet/deploy.ts --config <cfg> --url <rpc> --confirm-cluster devnet --payer <path> --upgrade-authority <upgrade vault> --expected-hash <hash>` | Refuses a `.so` whose executable hash (`solana-verify get-executable-hash`) is not `--expected-hash`, and a `short-delays` `.so` on any cluster but localnet and devnet. Runs the guards below, then `solana program deploy` with the deployer as temporary upgrade authority, then `set-upgrade-authority` to the upgrade vault. If the handover fails, it prints the exact retry command and exits non-zero. It re-reads ProgramData to confirm. Build with `solana-verify build -- --features short-delays` first so the hash is reproducible. |
| 2. Initialize | `bun scripts/devnet/init.ts --config <cfg> --url <rpc> --confirm-cluster devnet --step <protocol\|product\|reserve\|promote> --out init.json` | One proposal per step, in that order. `protocol`: `initialize_protocol` for the upgrade multisig, whose vault signs and pays rent (send it about 0.1 SOL first; the rent collector must not be an account of the program). `product`: `create_product`, then, after the config delay, `activate_product`. `reserve`: `init_reserve` in its sandbox (the reserve mint must be owned by the configured token program and have 6 decimals). `promote`: only after steps 3, 4 and 4b have executed: it runs the sandbox verify (roles, guardians and the two-vetoer floor, allowlist root, config including `compliance_account`) and refuses until it passes (audit #5 S-R4-5). |
| 3. Allowlist | `bun scripts/devnet/allowlist.ts --config <cfg> --proofs proofs.json --out allowlist.json` | Builds the Merkle tree, writes every owner's proof for the app to serve, and the `set_allowlist_root` proposal. |
| 4. Roles and caps | `roles.ts`, `caps.ts` | Optional. Role changes are two-step: the admin proposes (`propose_role`, with `cancel_pending` first when another handover is pending), the new key accepts with `accept_role` within 72 hours; a new operator accepts with `accept_operator` only after the config delay, then within 72 hours, and the admin or a guardian (not the pauser) may veto it meanwhile (ADR 0040). A set pauser is replaced in two runs (audit #5 NEW-P2-1): the first proposes `propose_config_change([RevokePauser])`, which activates after the config delay unless a guardian or the admin vetoes it; once it has, the next run proposes the new key. `roles.ts` also cancels a pending operator or pauser handover the config does not ask for. A pending admin handover is kept if the config names it as `nextAdmin`; otherwise `roles.ts` refuses unless `--cancel-admin` is passed. Every cancellation is logged and named in the proposal title. `set_config` proposals are sparse: they carry only the fields they change, and are wrapped as `refresh, set_config, refresh` when `c`, the NAV-move bound or the stress buffer changes, and the proposal memo lists them. The config's optional `guardians` (up to 3; none when empty) are applied by `roles.ts`, which appends `set_guardians` when the chain differs. |
| 4b. Compliance account | `bun scripts/devnet/destinations.ts --config <cfg> --url <rpc> --confirm-cluster devnet --out destinations.json`, then after the destination delay `… --activate --fee-payer <address>` | Required before promote on devnet: promote checks `compliance_account` against the file's `complianceAccount`. It is set only through `propose_destination(4)`, under `DESTINATION_DELAY_SECS` (60 s on devnet's `short-delays` build; 48 h in the default build), then `activate_pending_destination` by anyone within 72 h. The account must be a wallet (a Squads vault qualifies) that was never an operator key. Start it as soon as `init.ts --step reserve` has executed (the three instructions take the reserve's accounts), so the wait overlaps steps 3 and 4. |
| 5. Verify | `bun scripts/devnet/verify.ts --config <cfg> --url <rpc> --confirm-cluster devnet --expected-hash <hash>` | Read-only post-deploy checks, below. `initialize` does not set the allowlist root, so run it only after the allowlist proposal (step 3) has executed, or the root check fails. |

Members create each proposal in the admin console (or the Squads app) and approve and execute it in the Squads app, after checking it locally with `bun run verify-proposal` ([Verify a proposal](../security/verify-proposal.md)); the admin console shows it decoded, read-only. The time lock counts from approval. Each payload names `executeComputeUnitLimit`: the execute transaction starts with `SetComputeUnitLimit` of that value, because a large proposal such as `initialize` passes the 200,000-CU default at `opt-level = "z"` (see [Compute units](compute-units.md)).

### Guards before anything is sent

| Guard | Rule |
|---|---|
| Cluster | The RPC URL must parse as `http(s)`. Monikers and empty strings are refused. The cluster's genesis hash must be devnet's (`EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG`). Mainnet's (`5eykt4UsFv8P8NJdTREpY1vzqKqZKvdpKuc147dw2N9d`) is always refused. The normalised URL is what the CLI receives. |
| Upgrade authority | `--upgrade-authority` must equal the config's `upgradeAuthority`, which must equal the vault derived from `upgradeSquads.multisig` and its vault index. `admin` must equal the admin multisig's vault. A vault index that is not an integer from 0 to 255 is refused. |
| Multisigs | Both are owned by the Squads v4 program, autonomous (`config_authority` is the default key), with exactly the configured members, each able to vote, exactly the configured threshold, and a time lock at or above the floor (300 s admin, 3,600 s upgrade on devnet). |
| Payer file | No group or other permission bits. |
| Build flavour | A `.so` that holds the marker `MUTAV_BUILD_FLAVOUR=short-delays` is deployed on localnet and devnet only, by the cluster the genesis hash proved (#188). |
| Reserve mint | Owned by the configured token program, 6 decimals. The program also requires 6 decimals in `initialize`. |
| Money accounts | Treasury and payments accounts hold the reserve mint, are distinct, and are not owned by the operator, the capital wallet or the vault authority. The program enforces the same rule. |

### Post-deploy checks (`verify.ts`)

- The deployed program is the verified build: the ProgramData program bytes hash to `--expected-hash` (computed as `solana-verify get-program-hash` does).
- Off localnet and devnet, the deployed program is not a `short-delays` build: ProgramData holds no `MUTAV_BUILD_FLAVOUR=short-delays` marker (#188). This holds after an upgrade too, when `config_delay_secs` still reads its old value.
- Upgrade authority equals the configured upgrade vault.
- `feature_flags == 0`.
- Admin, operator, pauser and the allowlist root are as configured. No operator, pauser or admin handover is pending. The guardians are exactly the config's `guardians` (none when the list is empty or absent).
- Off localnet (devnet, and mainnet when it comes), at least two vetoers besides the admin are set: the pauser and a guardian, or two guardians (audit #5 NEW-P2-1). A vetoer may not veto its own removal and filling an empty seat is instant, so with one vetoer left a compromised admin fills the vacated seat with its own key and removes the last honest vetoer after one delay. The program cannot know its cluster, so `verify.ts`, `verify-proposal` and the governance watch enforce the floor, not the program. Appoint the replacement before proposing any removal ([runbook](../security/incident-response.md#rotating-a-vetoer)).
- No pending config change is owned by the program (an account another program owns at the pending-config PDA is printed as a NOTE, not a failure; audit #5 S-R4-4).
- The rent collector and the compliance account are not accounts of the program (audit #5 AV-P2-4); the compliance account equals the file's `complianceAccount` (required on devnet, audit #5 R5T-2), set after init with `destinations.ts`.
- `config_delay_secs` equals the file, and off localnet and devnet is at least 86,400 s (audit #5 D-P2-1).
- Every other `VaultConfig` field equals the config file, the three ADR 0019 carves (`stress_buffer`, `max_queue_wait_secs`, `max_reinstate_age`, 0 when the file leaves them out) included; a test requires every cap to be compared: `c`, fee take, every cap including `max_nav_move_bps` and the stress buffer, decimals 6, mint, token program, money accounts, capital wallet.
- On devnet, the locked devnet values of ADR 0028 (`DEVNET_LOCKED` in `scripts/devnet/lib/compare.ts`).
- The reserve mint is owned by the configured token program and has 6 decimals.
- Treasury and payments accounts hold the reserve mint and are not owned by the operator.
- Both multisigs: Squads v4 owner, no config authority, exact members and threshold, time lock at or above the floor.

After the deploy, live accounts are dumped into `tests/fixtures/layout/v1/` and decoded in CI, so every later upgrade is checked against real bytes.

### Turning on idl-compat at deploy

The `idl-compat` CI job stays inactive until a `v*` tag exists. Once it is active, it downloads `mutav.json` from that tag's GitHub release with `gh release download`, so the tag needs a release object, not only a git tag. Turn it on with the devnet deploy:

1. Tag the exact commit you deploy as `v1.0.0-devnet` and push the tag. Create its release: `gh release create v1.0.0-devnet --verify-tag --prerelease --notes "devnet deploy"`.
2. Run `release.yml` with `ref: v1.0.0-devnet`, `cluster: devnet` and `attach_to_release` on. The release then carries `mutav.json`, `mutav.so` and `mutav.hash` from the verified build. Deploy that `mutav.so`, and pass the contents of `mutav.hash` as `--expected-hash` to `deploy.ts` and `verify.ts`.
3. Confirm that `mutav.hash` equals `solana-verify get-program-hash <program ID> --url <rpc>`. `verify.ts` checks the same thing.

From then on, every PR's IDL is compared against that release. Enum variants, error codes and instruction accounts (including PDA seeds and fixed addresses) are append-only or frozen. Type forms the check does not model make it fail closed.

### First money in

The program refuses `contribute_fees` and `sweep_income` with `NoSharesOutstanding` while no shares exist. The first step after the deploy is therefore a deposit from the MUTAV capital wallet: `request_deposit`, then an admin `fulfil_deposits`, then `claim_shares`. Guarantee fees and issuer income wait until that fill.

## The layout freeze

From the first devnet deploy, layout v1 is frozen.

- Account changes are carves from `_reserved` or new accounts, checked against the v1 fixtures.
- Existing instructions keep their arguments and account lists; changes go in a `_v2` instruction. A CI job diffs the IDL against the last release.
- The error list and event fields are append-only.
- New instructions and logic-only changes can still ship as upgrades, through the upgrade multisig's time lock.

## Upgrades

Summary of [spec §14.5](../spec.md#145-upgrade-runbook).

1. **Before merge.** ADR and spec update in the same PR. No diff in the `pay_claim` path. Layout, padding-preservation, `idl-compat` and full test suites green. Client published as a minor version, and indexers updated to tolerate new fields and events before the program changes.
2. **Rehearse.** On a fork of the live cluster against real accounts, then on devnet with the same threshold and time lock.
3. **Build and buffer.** `solana-verify build`; write the buffer; set the buffer authority to the upgrade vault; the buffer hash must equal the build hash. `upgrade-proposal.ts --expected-hash` re-checks this at `confirmed`: buffer owner, buffer authority, buffer hash, the build flavour (no `short-delays` buffer off localnet and devnet) and ProgramData's upgrade authority. It sizes `ExtendProgramChecked` from the buffer itself.
4. **Propose.** One Squads vault transaction: `ExtendProgramChecked` first if ProgramData is too small, then `Upgrade`, nothing else. The IDL write and the verify record follow in their own proposal after the upgrade executes. Each signer reproduces the hash and decodes every instruction in the stored message. Any `SetAuthority` is a reason to reject.
5. **Execute and verify.** After the time lock. Check the on-chain hash with `solana-verify`, then smoke-check that `refresh` succeeds and carved fields read zero.
6. **Enable features separately.** A feature bit is set later by its own time-locked `set_config`, after an observation period.

| Time lock | Devnet | Real pilot and mainnet |
|---|---|---|
| Admin multisig | 5 min | 24 h |
| Upgrade multisig | 1 h | 7 days |

The exit fallback (any signer may fill the head redemption after `max_queue_wait_secs`) is off on devnet (`0`). When it is turned on, the upgrade time lock must be at least the wait, so holders can leave before an upgrade takes effect.

## Day-to-day operations

### Cranks

| Crank | Who runs it | When |
|---|---|---|
| `refresh` | Anyone; the MUTAV app in practice | Regularly, so the published NAV, mode and coverage stay current. The cadence is not yet set ([open questions](../meta/open-questions.md#possible-improvements)). Fills evaluate the NAV guard inline, so they do not depend on a fresh `refresh`. |
| `advance_queue_head(queue, max)` | Anyone; the MUTAV app in practice | Before every admin fill, once per queue, so the batch starts at a live head. Moves no money. |
| `skim(account)` | Anyone; a monitor | Whenever `reserve`, `pending_deposits` or `claims` holds more than its tracked total (the governance watch alerts above R$10): it moves the surplus into `unsolicited`, outside NAV ([ADR 0024](../decisions/0024-unsolicited-money-and-backstop.md)). |

### Monitoring and alerts

| Signal | Source | Action |
|---|---|---|
| Under-coverage | `ModeChanged { to: MODE_UNDER_COVERED, deficit }` | New guarantees and redemption fills stop. Claims keep being paid. Deposit fills still run. The admin decides on capital or a backstop. |
| NAV halt | `FulfilHaltRaised`; a fill refused with `FulfilHalted` before any `refresh` latched it | Fills stop. The admin investigates, then runs `clear_fulfil_halt(nav_bounds)`. |
| Frozen reserve account | `ReserveFrozenDetected { token_account }` | Contact the issuer. A frozen reserve blocks `pay_claim`, so MUTAV pays agencies by Pix from its own bank and the reserve reimburses the payments account later. |
| Untracked balance | Token balance above the tracked total, or a non-zero inbox outside a statement; any `unsolicited` balance older than 30 days | Run `skim`; inbox money on no issuer statement is classified; then return or book it ([unsolicited money](#unsolicited-money)). |
| Unsolicited moves | Every `UnsolicitedClassified` and `UnsolicitedReturned` since the last watch run (HIGH) | Check each against the runbook: classify only after every statement of the period was swept; a return only to the sender of the transfer its `ref_hash` names. |
| Payments account owner change | Watcher on the payments token account | Investigate before the next `pay_claim`. |
| Operator activity | Feed of registrations, closes, filings, payments and settlements in the last 24 h | Early detection of unexpected operator actions. |
| Pending proposals | Scan of every live Squads proposal of both multisigs | Reject or cancel stale or unexpected proposals. A `set_config` proposal must not carry stale values over a newer one. |
| Pending handovers | `pending_operator`, `pending_pauser` and `pending_admin` with their expiry | Expect only handovers the admin proposed; cancel any other with `cancel_pending`. |

## Runbooks

### Operator compromise

```mermaid
flowchart LR
  F[Freeze<br/>pauser: revoke_operator,<br/>pause if needed] --> A[Appoint<br/>admin: propose_operator<br/>new key: accept_operator<br/>after the config delay]
  A --> R[Reconcile<br/>platform records vs<br/>on-chain events]
  R --> C[Correct<br/>close_guarantee VOID;<br/>later: reinstate_guarantee,<br/>amend_claim 0]
  C --> L[Resume<br/>admin signs fills again]
```

1. **Freeze.** The pauser (or the admin) runs `revoke_operator` at once, and `pause` if needed. Operator instructions fail from the next slot. The pending operator key is cleared; the pending pauser key is left alone.
2. **Appoint.** The admin proposes a new operator with `propose_operator(key)`; the new key accepts with `accept_operator` once the config delay has passed (48 h at L1, ADR 0040), then within 72 hours. Bank-first payment covers claims meanwhile; the admin or a guardian (not the pauser) may veto a hostile appointment with `cancel_pending_operator`. **Upgrading to the ADR 0040 binary:** cancel any pending operator proposal (`cancel_pending_operator`) before the upgrade, because a proposal made under the old binary has no ready time and could be accepted without the delay. If the pauser key is also suspect, remove it first and propose the operator only after that removal has taken effect ([Pauser compromise](#pauser-compromise)): a rogue pauser can revoke every new operator.
3. **Reconcile.** The new operator compares the platform's contract registry with on-chain events since the compromise.
4. **Correct with ordinary operator actions.** Unknown registrations: `close_guarantee(CLOSE_VOID)`. Unknown or wrong filings: the protocol admin withdraws them with `withdraw_filing`, and the operator files again where needed. Wrongful closes cannot be reversed on-chain (`reinstate_guarantee` is not in v1, ADR 0040), and the reconciliation records them. There is no admin rollback instruction.
5. **Accept the bounded loss.** Claim payments are irreversible. They are bounded by the admin's claim caps and land in MUTAV's own payments account.
6. The admin signs no redemption fill until reconciliation is done.

### Pauser compromise

A pauser key can revoke the operator, which stops claim payments until the pauser is removed and a new operator accepts. Order matters: `revoke_operator` also clears a pending operator, so an operator proposed while the rogue pauser is still set gets revoked again.

1. Remove the pauser first: `propose_config_change` with a lone `RevokePauser` param, applied after the config delay (audit #5 NEW-P2-1). `revoke_pauser` only clears a pending pauser, and `propose_role(ROLE_PAUSER, key)` is refused while a pauser is set (`LooseningNeedsDelay`).
2. Then appoint the operator: `propose_operator(key)`, and the new key signs `accept_operator` after one more config delay (ADR 0040).
3. Propose a new pauser with `propose_role(ROLE_PAUSER, key)` once the seat is empty.

A doubtful pauser cannot veto its own removal. Bank-first payment by Pix covers agencies in the meantime. Full steps: [incident response](../security/incident-response.md#pauser-compromise).

### Claims above the per-call cap

1. The operator files the claim for the full amount; `file_claim` has no per-call limit. NAV reflects it at once.
2. The admin proposal runs `approve_claim(notice, amount, expected_revision)` with the exact amount and the filing's current revision; no cap raise (ADR 0039). Until the approval executes, `pay_claim` refuses the claim with `ClaimCallCapExceeded`, and the filing stays `FILED` with its provision booked.
3. While the approval waits on the time lock (and its delay, below), MUTAV may pay the agency by Pix from its own bank first.
4. After the time lock, the operator runs `pay_claim(notice, expected_amount)` for exactly the provision, which reimburses the payments account. If the payment fits the 31-day window it pays at once; if not, it pays from `approved_at` plus the config delay (`ApprovalNotReady` before), and the pauser or a guardian may `veto_approval` meanwhile. After a veto the claim needs a new approval, which restarts the delay.

To settle for less than filed, the operator will amend the claim down first with the later `amend_claim`. An amendment resets the approval.

### Unsolicited money

Built in the layout pass ([ADR 0024](../decisions/0024-unsolicited-money-and-backstop.md), spec §5.3b). Unsolicited money stays outside NAV and coverage until it is returned or booked; the full runbook is in [incident response](../security/incident-response.md#unsolicited-money-and-backstops).

1. Anyone runs `skim` on a tracked account; the admin runs `classify_unsolicited` for inbox money that is on no issuer statement, only after every statement of the period was swept.
2. Screen the source.
3. If the sender is identified and asks within 30 days, the admin sends the money to MUTAV's compliance account with `return_unsolicited` (source `Unsolicited`; audit #5 R5T-2), and MUTAV screens and refunds the sender off-chain. `/admin` takes the original transfer's signature, checks that it brought at least the amount in at most 30 days ago, and sets `ref_hash = sha256(signature bytes)`; every signer checks the same with `verify-proposal --transfer-sig`.
4. Otherwise the admin books it with `book_unsolicited` (kind `UNSOLICITED`). Amounts below R$10 are booked directly; the threshold is a runbook and app value, not an on-chain field.
5. Foreign classic SPL tokens go back with `return_unsolicited` (source `Foreign`), SOL above the rent-exempt minimum of this reserve's config, state or vault authority with source `Lamports`. Foreign tokens are never listed in the app.
6. Surplus shares in `pending_redemptions` go back with source `PendingRedemptionsSurplus`, or the admin burns them (a `refresh` first in the same transaction).

### Underwater reserve

The reserve is underwater when NAV per share falls below the smallest published unit while shares are outstanding (`net_assets × NAV_SCALE < shares_outstanding`). Both fills refuse with `ReserveUnderwater`; `cancel_deposit` and `cancel_redeem` stay open. Recovery is a MUTAV backstop: the protocol admin books MUTAV's money with `book_unsolicited` (kind `BACKSTOP`, `ref_hash` committing to the founders' signed decision record). No shares are minted and there is no fee take, so the whole amount raises NAV for every holder; it counts as a verified inflow, so the NAV guard does not halt fills. A backstop is accepted even at the locked minimum shares, so a wound-down reserve can pay its last claims. `contribute_fees` is not a backstop path: it takes the fee take and is refused there ([booking a backstop](../security/incident-response.md#booking-a-backstop)).

### Stuck queue head

v1 fills whole requests only. A redemption head larger than the available budget blocks the queue until free capital grows. The consoles show the amount needed against the amount available. Devnet request sizes stay below free capital. A head worth 0 BRS at fill time is never filled, and a head whose price limit (`min_shares_out`, `min_assets_out`) is not met stops the batch: the owner cancels it with `cancel_deposit` or `cancel_redeem`, or the admin parks it with the same instruction so the queue moves on, and the owner collects later ([ADR 0030](../decisions/0030-admin-cancel-parks-the-request.md)).

### Capital provider removed from the allowlist

Exit stays open: a wallet that holds shares can still `request_redeem`. A pending deposit from that wallet can be parked by the admin with `cancel_deposit`: nothing moves, `DepositParked` is emitted and the deposit queue moves on. The BRS stays in `pending_deposits`, owed to the owner, who collects it into its own token account with its own `cancel_deposit`. The owner cannot make the park fail, and there is no expiry or sweep.

### Claim notices are not built yet

The gate that holds capital fills while a missed-rent notice is open is not in v1; it is built with the exit fallback, before outside capital ([ADR 0025](../decisions/0025-exit-fallback-cooldown-exit.md)). Until then, the operator files the claim before any capital fill.

### Adapter emergency

Not in the pilot binary. With the first adapter upgrade, guardians, the pauser and the admin can disable an adapter, raise its haircut and sell an impaired position back into `reserve` at once; undoing any of it goes through the admin time lock. See [Incident response](../security/incident-response.md#adapter-emergency) and [ADR 0027](../decisions/0027-multi-asset-adapters-liquidity-floor-rebalancing.md).

## Sources

- [Repository README, Deploying](../../README.md#deploying)
- Devnet scripts: [`scripts/devnet/`](../../scripts/devnet/) (`deploy.ts`, `init.ts`, `allowlist.ts`, `roles.ts`, `caps.ts`, `verify.ts`, `dry-run.ts`, `devnet.example.json`)
- Upgrade proposal composer: [`scripts/release/upgrade-proposal.ts`](../../scripts/release/upgrade-proposal.ts)
- Key check: [`scripts/check-no-keys.sh`](../../scripts/check-no-keys.sh)
- Fork tests: [`tests-fork/README.md`](../../tests-fork/README.md)
- [Specification §6 Under-coverage mode](../spec.md#6-under-coverage-mode), [§14.5 Upgrade runbook](../spec.md#145-upgrade-runbook), [§14.6 Rollback](../spec.md#146-rollback), [§14.7 Layout-stability tests](../spec.md#147-layout-stability-tests)
- Pilot app spec: [`app/docs/spec.md`](../../app/docs/spec.md)
- [Solana CLI program deployment](https://solana.com/docs/programs/deploying)
- [solana-verify](https://github.com/Ellipsis-Labs/solana-verifiable-build)
- [Squads v4 documentation](https://docs.squads.so/)

## Decisions

- [ADR 0008: Uniform capital flow and pause scope](../decisions/0008-uniform-capital-flow-and-pause-scope.md)
- [ADR 0011: Phase-2 instant exit and upgrade readiness](../decisions/0011-phase2-instant-exit-and-upgrade-readiness.md)
- [ADR 0015: Admin clears the fulfil halt](../decisions/0015-admin-clear-fulfil-halt.md)
- [ADR 0018: BRS-only pilot reserve](../decisions/0018-brs-only-pilot-reserve.md)
- [ADR 0019: v1 layout for the devnet release](../decisions/0019-v1-layout-for-the-devnet-release.md)
- [ADR 0020: Operator/admin separation and operator-compromise recovery](../decisions/0020-operator-admin-separation-and-recovery.md)
- [ADR 0021: Claims: approval, amendment and exact payment](../decisions/0021-claims-approval-amendment-exact-payment.md)
- [ADR 0022: Coverage: stress buffer and underwater reserve](../decisions/0022-coverage-stress-buffer-underwater-reserve.md) (amends 0016)
- [ADR 0023: Capital flows and exit rights](../decisions/0023-capital-flows-and-exit-rights.md)
- [ADR 0024: Unsolicited money and backstop contributions](../decisions/0024-unsolicited-money-and-backstop.md)
- [ADR 0025: Exit fallback: a cooldown exit after `max_queue_wait_secs`](../decisions/0025-exit-fallback-cooldown-exit.md)
- [ADR 0026: Program simplification for the freeze](../decisions/0026-program-simplification-for-the-freeze.md)
- [ADR 0027: Multi-asset adapters, liquidity floor and rebalancing](../decisions/0027-multi-asset-adapters-liquidity-floor-rebalancing.md) (Proposed; who moves assets and the emergency path are decided)
- [ADR 0028: Pilot parameters](../decisions/0028-pilot-parameters.md)
- [ADR 0029: Claims and capital rules in the program](../decisions/0029-claims-and-capital-rules-in-the-program.md)
