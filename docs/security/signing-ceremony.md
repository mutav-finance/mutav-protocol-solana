# Signing ceremony

This page lists, in order, the steps every Squads proposal goes through on the protocol admin multisig or the upgrade multisig: a program upgrade, a protocol-admin instruction, a member or threshold change. It is for multisig members. The rules behind the steps, and the check itself, are in [Verify a proposal](verify-proposal.md).

The steps exist because an approval on a hardware wallet is a blind signature: the device shows a hash, not the instructions, and a compromised browser can show one transaction while the wallet signs another. Verification moves off the browser, onto each member's own machine.

Three rules hold at every step: announce and confirm over two independent out-of-band channels, approve through two different interfaces, and sign with a hardware wallet only.

The steps follow the SEAL and Squads guidance listed under Sources. The upgrade path is [spec §14.5](../spec.md#145-upgrade-runbook), which makes the `verify-proposal` step mandatory.

## Before the proposal exists

1. **Write and commit the intent.** Open a PR adding `governance/intents/<cluster>/<first 8 chars of the multisig>/<index>.json`: the multisig, the transaction index it will take, the instructions with decoded arguments and accounts, and for an upgrade the tag and expected executable hash. Another member reviews it. The proposal is created only after the PR is merged.
2. **For an upgrade, reproduce the build.** Each member runs `solana-verify build --arch v3 --cargo-build-sbf-args="--tools-version v1.57"` at the tag on their own machine and records the hash. A devnet release built with the `short-delays` test features says so in its summary; for such a release append `-- --features short-delays` ([Verify a proposal](verify-proposal.md#run-the-check)). No such release exists yet. The upgrade proposal holds only the `Upgrade` (and at most one `ExtendProgramChecked`); the Program Metadata IDL write and the verify-PDA write go in their own follow-up proposal, with its own intent, after the upgrade executes. The buffer's authority is the upgrade **vault** PDA, not the multisig address.

## Create the proposal

3. **Create only.** One member, CI or the release workflow creates the vault or config transaction and its proposal, and does not approve in the same transaction. For a protocol-admin action, the member imports the vault transaction exported from the pilot app's `/admin` into the Squads app; `/admin` itself never asks a wallet to sign. The wallet preview at this step shows only the Squads create instructions: it says nothing about what the proposal will do, so it proves nothing.
4. **Announce it on two independent channels.** Give the multisig and the transaction index on both. The [governance watch](governance-watch.md) reports the new index on its next run.

## Each member, independently

Steps 5 to 9 apply the rules of [Verify a proposal](verify-proposal.md#the-rules). That page explains each one.

5. **Verify on your own machine, with your own RPC provider.** Run `bun run verify-proposal` against the committed intent file. Approve only on `MATCH` (exit code 0).
6. **Compare the digest out of band** with another member. Any mismatch stops the ceremony.
7. **Check for durable nonces.** No nonce account may name your key as authority (the watch checks this every run; check it yourself before signing). Refuse any transaction whose first instruction is `AdvanceNonceAccount`.
8. **Approve through different interfaces.** Members approve through two different interfaces, for example the Squads app and the Squads CLI. Nobody approves from the interface that composed the proposal.
9. **Hardware wallet only, approve only.** Never use "Approve + Execute". Never sign with a durable nonce.
10. **Confirm** the index and the digest you checked to the other members.

**Stop rules, at any step:** a request to re-sign after a "failure"; unexplained urgency; a blind-signing prompt you did not expect; an unknown program ID; any nonce. Each one means stop and treat it as an incident ([incident response](incident-response.md)).

## During the time lock and after

11. When the time lock has passed, re-run `verify-proposal`, then execute as a separate step.
12. After an upgrade, check the deployed program hash against the verified build.
13. **Update the expected state.** In a PR, set `lastKnownTransactionIndex` to the executed index in `governance/expected-state.<cluster>.json` and change whatever the proposal changed (members, threshold, time lock, a role, a cap, the executable hash). Until it merges, the watch keeps reporting the index. Do the same for a cancelled or rejected proposal (index only).
14. Reclaim rent and cancel stale proposals. A stale Approved proposal can still be executed until a threshold cancels it; the governance watch alerts on every Active or Approved proposal, whatever its index.

## Sources

- [SEAL multisig best practices](https://frameworks.securityalliance.org/wallet-security/secure-multisig-best-practices), [Squads advanced security](https://docs.squads.so/main/additional-resources/advanced-security-best-practices.md)
- [Verify a proposal](verify-proposal.md), [Governance watch](governance-watch.md), [Governance and keys](governance-and-keys.md), [spec §14.5](../spec.md#145-upgrade-runbook)
