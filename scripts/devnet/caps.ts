/**
 * `set_protocol_config` (fee take, coverage floor, cover-adjust ceiling) and
 * `set_reserve_config` (caps, coverage ratio, settle grace; wrapped in
 * `refresh` when a field needs it) with the config file's values, as one
 * unsigned Squads proposal. Run after `promote_reserve` to raise the sandbox
 * caps (plan D6). Every other field is read from the chain and kept.
 *
 *   bun scripts/devnet/caps.ts --config <deploy.json> --url <rpc> [--confirm-cluster devnet] --out <proposal.json>
 */
import { createNoopSigner, type Instruction } from '@solana/kit';
import { assertConfigCluster, guardCluster, opt, parseArgs, req, type Args } from './lib/cli';
import { composeConfigLoosenings, composeSetCaps } from './lib/compose';
import { loadConfig } from './lib/config';
import { toPayload, writePayload } from './lib/proposal';
import { fetchChain, rpcFor } from './lib/rpc';
import { SQUADS_CONFIG_BUNDLE_COMPUTE_UNIT_LIMIT } from './lib/compute';
import { REFRESH_DISCRIMINATOR } from '../../clients/js/src';
import { assertAdminIsVault } from './init';

export async function main(args: Args) {
  const cfg = loadConfig(req(args, 'config'));
  const guarded = await guardCluster(opt(args, 'url'), opt(args, 'confirm-cluster'));
  assertConfigCluster(guarded, cfg.cluster);
  const { url } = guarded;
  await assertAdminIsVault(cfg);
  const chain = await fetchChain(rpcFor(url), cfg);
  const admin = createNoopSigner(cfg.admin);
  // ADR 0038 d7: tightening params apply at once; loosening ones are proposed
  // and activated after `config_delay_secs` (see the printed instructions).
  const loosen = await composeConfigLoosenings(cfg, chain, admin);
  const ixs = [...(await composeSetCaps(cfg, chain, admin)), ...loosen];
  if (loosen.length) console.log('loosening params are proposed with propose_config_change: activate them with activate_config_change after config_delay_secs');
  if (ixs.length === 0) {
    console.log('caps already match the config; nothing to propose');
    return;
  }
  writePayload(
    req(args, 'out'),
    toPayload(
      {
        title: 'MUTAV: set caps and parameters',
        cluster: cfg.cluster,
        multisig: cfg.squads.multisig,
        vaultIndex: cfg.squads.vaultIndex,
        vault: cfg.admin,
        ...(ixs.some(isRefresh) ? { executeComputeUnitLimit: SQUADS_CONFIG_BUNDLE_COMPUTE_UNIT_LIMIT } : {}),
      },
      ixs,
    ),
  );
}

/** `refresh` in a proposal means the bundle's larger execute limit. */
export const isRefresh = (ix: Instruction) => Buffer.from(ix.data!.subarray(0, 8)).equals(Buffer.from(REFRESH_DISCRIMINATOR));

if (import.meta.main) await main(parseArgs());
