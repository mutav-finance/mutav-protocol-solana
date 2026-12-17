# Verify a proposal before you approve it

This page holds the rules for approving a Squads proposal on the protocol admin multisig or the upgrade multisig, and explains the check each member runs first. It is for multisig members and for anyone reviewing how proposals are signed. Other pages link here and do not restate the rules.

Every member runs `verify-proposal` on their own machine before approving a proposal. The check was built after internal audit #2 ([report](../reviews/2026-10-internal-audit-2.md), findings NEW-R3-1, NEW-R3-2, S9 and S14).

**Why it is needed.** Squads `proposal_approve` commits to the multisig and the transaction index only. The wallet cannot show more: hardware wallets blind-sign every Squads instruction, and browser wallets show an unknown-program call. The member's approval means whatever the `VaultTransaction` or `ConfigTransaction` account at that index holds. A script on the page that builds the transaction can also change what the page shows. This tool reads that account from an RPC the member picks, decodes it, and compares it with an intent file the members reviewed in a repo PR before the proposal existed.

## The rules

1. **Intent first.** Every proposal has an intent file, reviewed and merged in a PR **before** the proposal is created.
2. **Two interfaces.** One interface composes, a second one approves. Export the proposal from the reserve app's `/admin` (or CI), which signs nothing, and create it by importing the vault transaction into the Squads app; then run this check from a clean clone and approve from the Squads app or the Squads CLI on your own machine. `/admin` also drafts the intent file and prints the command below for that proposal. Never approve in the interface that built the bytes.
3. **MATCH or nothing.** Approve only after `verify-proposal` prints `MATCH` and exits 0. Any `MISMATCH`, an error, or a warning you cannot explain stops the ceremony.
4. **Compare the digest.** Compare the transaction digest with another member over a second channel. Both runs must print the same digest.
5. **Approve only.** Never use "Approve + Execute". Execute is a separate step after the time lock, after re-running the check.
6. **Never sign with a durable nonce.** Never sign a member transaction (create, approve, execute) that uses a durable nonce: it stays valid indefinitely and can be replayed after the context has changed. Refuse any prompt whose first instruction is `AdvanceNonceAccount`. The check fails, whatever the intent says, on any System nonce instruction inside the vault message.

## Write the intent

Intent files live at

```
governance/intents/<cluster>/<first 8 characters of the multisig address>/<index>.json
```

for example `governance/intents/devnet/5842jNQd/12.json`. The index is the Squads transaction index the proposal will get (the multisig's `transaction_index` + 1 at creation). If another proposal takes the index first, rename the file in a new PR.

The format is validated by [`scripts/release/lib/intent.ts`](../../scripts/release/lib/intent.ts) (the `Intent` type and `parseIntent`). Unknown keys are refused. Examples, not tied to real proposals: [`set-reserve-config-max-tvl.json`](../../governance/intents/examples/set-reserve-config-max-tvl.json) (a vault transaction) and [`set-time-lock.json`](../../governance/intents/examples/set-time-lock.json) (a Squads config transaction).

| Key | Meaning |
|---|---|
| `version` | `"mutav-proposal-intent/v1"` |
| `cluster` | `"devnet"` or `"localnet"`. Mainnet is not supported. |
| `multisig`, `index` | The multisig address and the transaction index. Both must equal `--multisig` and `--index`. |
| `title`, `notes` | What the proposal does and why, in words. |
| `mutavProgramId` | Optional. The MUTAV program comes from `program.id` in `governance/expected-state.<cluster>.json`, not from the intent; if the intent names one, it must equal that ID or the intent is refused. |
| `minTimeLockSecs` | Required: the time-lock floor (ADR 0020). The floor applied is the larger of this and the multisig's `timeLockSecs` in `governance/expected-state.<cluster>.json`, so an intent can raise it but never lower it. The multisig's current time lock and the new value of any `SetTimeLock` action must be at or above it. Devnet and localnet: 300 (protocol admin multisig) or 3600 (upgrade multisig), applied on devnet from the redeploy ([Status](../status.md#what-runs-where)); real pilot: 86400 (protocol admin) or 604800 (upgrade). |
| `transaction.kind` | `"vault"` or `"config"`. |
| `transaction.vaultIndex`, `ephemeralSigners` | Vault transactions: the vault index (0) and the number of ephemeral signers (default 0). |
| `transaction.instructions` | Vault transactions: the instructions, **in order**. |
| `transaction.actions` | Config transactions: the Squads config actions, in order, each `{ "name", "args" }` (`AddMember { newMember, permissions }`, `RemoveMember { oldMember }`, `ChangeThreshold { newThreshold }`, `SetTimeLock { newTimeLock }`, `AddSpendingLimit { … }`, `RemoveSpendingLimit { spendingLimit }`, `SetRentCollector { newRentCollector }`). |
| `upgrade` | Program upgrades: `programId`, `buffer`, `spill` and `expectedHash` (the `solana-verify get-executable-hash` of the release build). |

Each instruction is `{ "program", "name", "args", "accounts", "remainingAccounts" }`:

- `program` is `mutav`, `loader` (BPF Loader Upgradeable), `system`, `spl-token`, `token-2022`, `ata` or `compute-budget`. MUTAV instructions use program names (`set_reserve_config`); native ones use their Rust variant names (`Upgrade`, `TransferChecked`, `SetComputeUnitLimit`).
- `args` and `accounts` use the names the report prints (the Codama client's names for MUTAV, e.g. `treasuryAccount`). Write the intent by hand from the change you mean to make, not by copying the report of the proposal you are checking.
- Values are exact. u64 values may be written as numbers or strings (`"5000000000"`); bytes are hex. Every named account must be listed.
- Two placeholders: `"$vault"` is the multisig's vault at `vaultIndex` (exact, derived); `"$any"` is allowed only for payer accounts (`ata.Create.payer`, `ata.CreateIdempotent.payer`, `loader.ExtendProgram.payer`, `loader.ExtendProgramChecked.payer`). Any message signer must still be the vault.
- An instruction the tool cannot decode (for example the Program Metadata IDL write or the verify-PDA write, in their own proposal: an upgrade transaction may not carry them) is listed as `{ "program": "raw", "programId", "dataSha256", "accounts": [{ "address", "signer", "writable" }], "reason" }`. The flags are the message's (the vault, as payer, is always a writable signer). Anything raw that the intent does not list this way is a mismatch. Raw entries are for unknown programs, and for an instruction of System, SPL Token, Token-2022, ATA or Compute Budget whose kind the tool does not decode (for example System `CreateAccountWithSeed`). A raw entry for the BPF Loader Upgradeable or the MUTAV program is refused. An instruction of a decoded kind whose data or accounts do not decode exactly (short data, extra trailing bytes the runtime would ignore, missing accounts), and any loader or MUTAV instruction that does not decode, always fails: it cannot be pinned by hash.

For an upgrade, the intent lists the loader `Upgrade` (and `ExtendProgramChecked` first if the program grows) with every account, and the `upgrade` block repeats the program, buffer and spill. An upgrade is an allowlist (audit S9, #146): the transaction may hold only that one `Upgrade` and at most one `ExtendProgram` or `ExtendProgramChecked` on the same program; any other instruction, loader (`Write`, `SetAuthority`, `Close`…) or not, is refused, in the intent and on chain.

## Run the check

From a clean clone at `main`, on your own machine:

```
bun install --frozen-lockfile
bun run verify-proposal --cluster devnet --rpc <your RPC URL> \
  --multisig <multisig> --index <n> --intent governance/intents/devnet/<ms>/<n>.json
```

Use an RPC URL you chose, **from a different provider than the other members use**. A malicious or compromised RPC can serve a benign-looking transaction account to everyone who reads through it; the digest comparison over a second channel only catches that when the members read through different providers. The tool refuses mainnet (by `--cluster`, by the URL and by the genesis hash), reads only from the RPC (never from the reserve app's API) and signs nothing.

For an upgrade, first reproduce the build at the signed release tag, as the release workflow does ([`release.yml`](../../.github/workflows/release.yml)):

```
git checkout <tag>
solana-verify build --arch v3 --cargo-build-sbf-args="--tools-version v1.57" \
  --library-name mutav --base-image <VERIFY_BASE_IMAGE from release.yml>
solana-verify get-executable-hash target/deploy/mutav.so
```

For a devnet release built with the `short-delays` features (the release summary's `features` line), append `-- --features short-delays` to the build command, as the workflow does; without it the hash never matches. `--arch v3` and the platform-tools version matter too: the tool defaults to v0 and to the image's compiler (v1.54), while Anchor and the tests use v3 and v1.57. Then add `--so target/deploy/mutav.so`. Without `--so` an upgrade always fails.

For a `return_unsolicited`, add `--transfer-sig <signature of the original transfer>` (audit #5 R5T-2). The program pays only the compliance account (design B), so this is a record check: the tool reads that transaction and fails unless `ref_hash = sha256(signature bytes)`, the transfer brought at least the amount into the reserve, and it is at most 30 days old (a burn of surplus shares: at most the shares it brought in). Without the flag a return always fails.

For a `propose_admin`, add `--new-admin-multisig <the new multisig>` ([ADR 0040](../decisions/0040-accept-operator-waits-the-config-delay.md)). The program accepts any key as the next protocol admin, and a vault address does not name its multisig, so you must. The tool fails unless the proposed key is vault 0 of that multisig, the multisig is a Squads v4 account with no config authority, and its time lock is at or above the floor of the current protocol admin multisig. It prints the new multisig's threshold, members and time lock: compare them with what the intent PR agreed. Without the flag a `propose_admin` always fails.

## What it checks

- The repo's `governance/expected-state.<cluster>.json` (or `--expected <file>`; localnet has no committed one) sets the MUTAV program ID and the time-lock floor: the multisig must be its protocol admin multisig or its upgrade multisig, the intent's `mutavProgramId` and `upgrade.programId` must be its `program.id`, and that ID is never accepted raw. The file is parsed strictly. The committed devnet file holds `<FILL…>` placeholders until the devnet redeploy fills them with the new `program.id` ([Status](../status.md#what-runs-where)), so until then verify-proposal refuses to run on devnet.
- The multisig is owned by Squads v4, has no config authority (spec §14.5 step 8) and meets the floor (the larger of `minTimeLockSecs` and expected-state's `timeLockSecs`); no `SetTimeLock` action goes below it.
- The account at the index is a `VaultTransaction` or `ConfigTransaction` of that multisig and index, of the kind the intent expects.
- Vault transactions: the vault index and ephemeral signers match; no address lookup tables; every message signer is the vault (or one of its ephemeral signers); every instruction is decoded and compared with the intent in order. Differences are listed one by one (extra, missing, reordered, other args, other accounts).
- Every MUTAV and loader instruction, and every decoded kind of the native programs, decodes exactly (no trailing bytes); otherwise the check fails, whatever the intent says.
- Upgrades (S9, S14): every loader instruction (selected by program id) decodes cleanly; the transaction holds only one `Upgrade` and at most one `ExtendProgram(Checked)` for the same program, nothing else (#146); the `Upgrade` names the intent's program, its ProgramData, the buffer, the spill and the vault as authority; the buffer is owned by the loader with the vault as authority, ProgramData's upgrade authority is the vault; the buffer's program bytes hash (solana-verify style: sha256 with trailing zero bytes trimmed) to the intent's `expectedHash` **and** to your `--so`; the buffer is not a `short-delays` build unless the cluster is localnet or devnet (it holds no `MUTAV_BUILD_FLAVOUR=short-delays` marker; a check of its own beside the hashes, #188); and the buffer contains the 32 bytes of the target program ID, so it was built with the right `declare_id!`.
- The proposal: status, approvals against the threshold, who approved, and when it becomes executable. A stale, rejected, cancelled or executed proposal is a warning: it can no longer be approved.

Every instruction is printed with every argument and account and a risk flag (`CRITICAL`: authority or code change; `HIGH`: moves money or changes reserve rules; `CAUTION`: worth a second look).

Three more rules apply to config changes:

- **A vetoer change stands alone and keeps two vetoers.** The check fails on a `propose_config_change` that mixes a `Guardian` or `RevokePauser` param with any other (the program refuses it too), on one that leaves fewer than two vetoers besides the protocol admin (the tool reads the protocol config and prints the vetoers left), and on two `propose_config_change` in one transaction. A change already pending on the target is a **warning**, not a failure: activation is permissionless, so the slot may clear before execution. There is no warning when the same message cancels or activates that slot first (audit #5 R5P-1, R5T-5).
- **Read a cancel in `/admin` too.** For a `cancel_config_change`, this tool checks only that the instruction matches the intent. A cancel acts on whatever is pending at execution. The `/admin` decoder names the target (the protocol config or the reserve's) and, for a live proposal, shows what the slot holds with `ready_at` and `expires_at` (audit #5 A-R3-1).
- **`max_held_bps` stays at or below the external slot's `cap_bps`** ([ADR 0045](../decisions/0045-settlement-floor-after-each-fill.md)). The tool checks it at two moments and prints both: once the proposal has run, and once the config change then pending is activated. That change is the one the proposal makes, or one already waiting on chain. A value neither touches is read from the chain. The check fails if the rule breaks at either moment. When the cap is lowered, put a lower `max_held_bps` in the same proposal (both are tightenings and apply at once), and cancel a pending change that would raise it again.

## What MATCH means

`MATCH` (exit code 0) means: the transaction account at that index, as your RPC serves it at `confirmed`, holds exactly the instructions or config actions of the intent, with the same arguments, accounts and order, and for an upgrade the buffer is your own reproduced build. It does not mean the change is a good idea; that was decided when the intent PR was reviewed. It also says nothing about the member transaction that carries your approval: the tool reads the proposal, not what your wallet is asked to sign, so whether that outer transaction uses a durable nonce (rule 6) is for you to check in the wallet prompt.

`MISMATCH` (exit code 1) lists each difference. Do not approve. Exit code 2 means the check could not run (bad arguments, an invalid intent, a refused cluster).

After approving, confirm the index and the digest you checked to the other members. Re-run the check before executing.
