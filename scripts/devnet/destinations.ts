/**
 * Money destinations to the config (ADR 0034 §7): the payments and treasury
 * accounts of the reserve, the protocol's rent collector and, when the file
 * names one, the compliance account. `init_reserve` and
 * `initialize_protocol` set the first three once; every later change, and
 * the compliance account from unset, is propose → the destination delay (the
 * pauser or a guardian may veto) → activate within 72 h. The delay is 48 h in
 * the default build and 60 s in the short-delays build devnet runs. On devnet
 * the compliance account must be active before `init.ts --step promote`.
 *
 *   bun scripts/devnet/destinations.ts --config <deploy.json> --url <rpc> [--confirm-cluster devnet] --out <proposal.json>
 *
 * writes the admin proposal with `propose_destination` for each destination
 * that differs from the config (cancelling first a live pending one for
 * another account). Once it is ready:
 *
 *   … destinations.ts … --activate --fee-payer <address> [--out tx.b64]
 *
 * prints an UNSIGNED transaction with `activate_pending_destination` for
 * every pending destination that is the config's and ready now
 * (permissionless: any key pays the fee and signs). Signs nothing.
 */
import { writeFileSync } from 'node:fs';
import { address, createNoopSigner } from '@solana/kit';
import { assertConfigCluster, guardCluster, opt, parseArgs, req, type Args } from './lib/cli';
import { composeActivateDestinations, composeDestinationChanges } from './lib/compose';
import { loadConfig } from './lib/config';
import { toPayload, unsignedTransaction, writePayload } from './lib/proposal';
import { fetchChain, rpcFor } from './lib/rpc';
import { assertAdminIsVault } from './init';

const iso = (secs: bigint) => new Date(Number(secs) * 1000).toISOString();

export async function main(args: Args) {
  const cfg = loadConfig(req(args, 'config'));
  const guarded = await guardCluster(opt(args, 'url'), opt(args, 'confirm-cluster'));
  assertConfigCluster(guarded, cfg.cluster);
  const rpc = rpcFor(guarded.url);
  const chain = await fetchChain(rpc, cfg);
  const now = BigInt(Math.floor(Date.now() / 1000));

  if (args['activate'] === true) {
    const ixs = await composeActivateDestinations(cfg, chain, now);
    if (ixs.length === 0) {
      console.log('no destination of the config is pending and ready');
      return;
    }
    const feePayer = address(req(args, 'fee-payer'));
    const { value: lifetime } = await rpc.getLatestBlockhash({ commitment: 'confirmed' }).send();
    const tx = unsignedTransaction(feePayer, lifetime, ixs);
    const out = opt(args, 'out');
    if (out) writeFileSync(out, tx + '\n');
    console.log(`unsigned activate_pending_destination x${ixs.length}, fee payer and signer ${feePayer}; valid until block height ${lifetime.lastValidBlockHeight}:`);
    console.log(tx);
    return;
  }

  await assertAdminIsVault(cfg);
  const { instructions, waiting } = await composeDestinationChanges(cfg, chain, createNoopSigner(cfg.admin), now);
  for (const d of waiting) console.log(`${d.name}: ${d.want} pending, ready at ${iso(d.readyAt)}, expires ${iso(d.expiresAt)}; run --activate then`);
  if (instructions.length === 0) {
    console.log('no destination to propose');
    return;
  }
  writePayload(
    req(args, 'out'),
    toPayload({ title: 'MUTAV: destinations to the config (after the destination delay)', cluster: cfg.cluster, multisig: cfg.squads.multisig, vaultIndex: cfg.squads.vaultIndex, vault: cfg.admin }, instructions),
  );
}

if (import.meta.main) await main(parseArgs());
