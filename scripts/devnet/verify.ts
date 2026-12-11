/**
 * Task 12, post-deploy checks (read-only):
 *
 * - the deployed bytecode is the verified build: the ProgramData program
 *   bytes hash to `--expected-hash` (`solana-verify get-executable-hash` of
 *   the verified `.so`; computed like `solana-verify get-program-hash`);
 * - upgrade authority == the config's `upgradeAuthority`;
 * - `feature_flags == 0`;
 * - admin, operator, pauser and the allowlist root as configured, with no
 *   pending operator, pauser or admin handover, no pending destination and
 *   no pending config change on the protocol or the reserve (audit #5 S-R4-4);
 *   the guardians are exactly the config's `guardians` (none when absent);
 *   not paused, no disabled op, no reserve admin (plan D5);
 * - every other `ProtocolConfig` / `ReserveConfig` field equals the config
 *   file (fee take, floor, ceiling, rent collector, config delay, reserve
 *   count, index, jurisdiction, c, open-provisions and cover-adjust caps off,
 *   every cap including the NAV-move guard, product mask and risk bands of
 *   the pilot, settle grace, reclaim off, decimals 6, mint, token program,
 *   money accounts, capital wallet);
 * - the sandbox: with `--sandbox` (before `promote_reserve`) the reserve
 *   must still be sandboxed and hold the sandbox caps (plan D6); without it,
 *   promoted, with the file's caps and, on devnet, the locked devnet values
 *   (lib/compare.ts `DEVNET_LOCKED`);
 * - the treasury and payments accounts hold the reserve mint and are not
 *   owned by the operator;
 * - the reserve mint: owned by `reserveTokenProgram`, 6 decimals;
 * - both Squads multisigs (admin and upgrade): owned by the Squads v4
 *   program, `config_authority == Pubkey::default()`, exactly the configured
 *   members (each able to vote) and threshold, `time_lock >=` the floor.
 *
 *   bun scripts/devnet/verify.ts --config <deploy.json> --url <rpc> [--confirm-cluster devnet] --expected-hash <sha256> [--sandbox]
 */
import { buildAllowlist } from '../../clients/js/src';
import { assertConfigCluster, guardCluster, opt, parseArgs, req, type Args } from './lib/cli';
import { checkDestinationKey, checkProgramHash, checkReserveMint, postDeployChecks } from './lib/checks';
import { parseExpectedHash } from './lib/hash';
import { programDataAddress, sandboxCaps } from './lib/compose';
import { checkDevnetLocked, checkMoneyAccounts, compareConfig } from './lib/compare';
import { loadConfig, type DeployConfig } from './lib/config';
import { accountData, accountInfo, fetchChain, rpcFor, type ReadRpc } from './lib/rpc';
import { checkSquadsAccount, squadsVaultAddress } from './lib/squads';

/** Both multisigs as configured, and each vault where the config says it is. */
export async function multisigChecks(rpc: ReadRpc, cfg: DeployConfig): Promise<string[]> {
  const out: string[] = [];
  for (const [label, m, vault] of [
    ['admin', cfg.squads, cfg.admin],
    ['upgrade', cfg.upgradeSquads, cfg.upgradeAuthority],
  ] as const) {
    const derived = await squadsVaultAddress(m.multisig, m.vaultIndex);
    if (derived !== vault) out.push(`${label} multisig: vault ${m.vaultIndex} is ${derived}, config says ${vault}`);
    out.push(...checkSquadsAccount(await accountInfo(rpc, m.multisig), m, label));
  }
  return out;
}

export async function main(args: Args) {
  const cfg = loadConfig(req(args, 'config'));
  const expectedHash = parseExpectedHash(opt(args, 'expected-hash'));
  const guarded = await guardCluster(opt(args, 'url'), opt(args, 'confirm-cluster'));
  assertConfigCluster(guarded, cfg.cluster);
  const { url } = guarded;
  const rpc = rpcFor(url);
  const pd = await accountData(rpc, await programDataAddress(cfg.programId));
  if (!pd) throw new Error(`program ${cfg.programId} is not deployed at ${url}`);
  const sandboxed = args['sandbox'] === true;
  const chain = await fetchChain(rpc, cfg);
  for (const n of chain.notes) console.log(`NOTE ${n}`);
  const failures = postDeployChecks(pd, chain, {
    upgradeAuthority: cfg.upgradeAuthority,
    admin: cfg.admin,
    operator: cfg.operator,
    pauser: cfg.pauser,
    allowlistRoot: (await buildAllowlist(cfg.allowlist)).root,
    guardians: cfg.guardians ?? [],
    sandboxed,
    cluster: cfg.cluster,
  });
  failures.push(...checkProgramHash(pd, expectedHash));
  failures.push(...checkReserveMint(await accountInfo(rpc, cfg.reserveMint), cfg));
  // Audit #5 AV-P2-4: initialize_protocol does not check the rent collector.
  for (const [label, key] of [['rent_collector', chain.protocol.rentCollector], ['compliance_account', chain.protocol.complianceAccount]] as const) {
    failures.push(...checkDestinationKey(label, key, await accountInfo(rpc, key), cfg.programId));
  }
  // In the sandbox the caps are init_reserve's (plan D6); caps.ts brings them to the file after promote_reserve.
  failures.push(...compareConfig(chain, sandboxed ? { ...cfg, caps: { ...cfg.caps, ...sandboxCaps(cfg) } } : cfg));
  if (cfg.cluster === 'devnet' && !sandboxed) failures.push(...checkDevnetLocked(chain));
  failures.push(
    ...checkMoneyAccounts(
      { treasury: await accountInfo(rpc, chain.reserve.treasuryAccount), payments: await accountInfo(rpc, chain.reserve.paymentsAccount) },
      cfg,
      chain.reserve.operator,
    ),
  );
  failures.push(...(await multisigChecks(rpc, cfg)));
  if (failures.length) {
    for (const f of failures) console.error(`FAIL ${f}`);
    process.exitCode = 1;
    return failures;
  }
  console.log('all post-deploy checks pass');
  return failures;
}

if (import.meta.main) await main(parseArgs());
