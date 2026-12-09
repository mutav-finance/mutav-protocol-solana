/**
 * Roles to the config, as an unsigned Squads proposal (ADR 0020, ADR 0033):
 * `propose_operator` for the reserve's operator and `propose_role(PAUSER)`
 * for the protocol pauser when they differ from the config. It also cancels
 * any pending handover the config does not ask for, including a pending
 * admin other than the config's `nextAdmin`, since verify.ts fails while one
 * waits. A pending admin handover is cancelled only with `--cancel-admin`;
 * without it the script refuses. Every cancellation is logged and named in
 * the proposal title. It appends `set_guardians` when the chain's guardians
 * differ from the config's optional `guardians` (up to 3; none when absent).
 * Each proposed key then signs its accept itself within 72 hours.
 *
 *   bun scripts/devnet/roles.ts --config <deploy.json> --url <rpc> [--confirm-cluster devnet] [--cancel-admin] --out <proposal.json>
 *
 * The admin handover (24 h delay, ADR 0034 §7), with `nextAdmin` in the config:
 *
 *   … roles.ts … --propose-admin --out <proposal.json>     # propose_admin(nextAdmin), current admin multisig
 *   … roles.ts … --accept-admin --multisig <new admin multisig> [--vault-index 0] --out <proposal.json>
 *
 * `--accept-admin` refuses before `ready_at` (24 h after the propose) and
 * after the 72 h window; the proposal is for the multisig whose vault is
 * `nextAdmin`. Signs nothing.
 */
import { address, createNoopSigner } from '@solana/kit';
import { assertConfigCluster, guardCluster, opt, parseArgs, req, type Args } from './lib/cli';
import { acceptAdminRefusal, composeAcceptAdmin, composeProposeAdmin, composeRoleChanges, composeSetGuardians, type RoleCancel } from './lib/compose';
import { loadConfig, type DeployConfig } from './lib/config';
import { toPayload, writePayload } from './lib/proposal';
import { fetchChain, rpcFor } from './lib/rpc';
import { parseVaultIndex, squadsVaultAddress } from './lib/squads';
import { assertAdminIsVault } from './init';

const iso = (secs: bigint) => new Date(Number(secs) * 1000).toISOString();

export async function main(args: Args) {
  const cfg = loadConfig(req(args, 'config'));
  // The cluster guard runs before any RPC call or file write.
  const guarded = await guardCluster(opt(args, 'url'), opt(args, 'confirm-cluster'));
  assertConfigCluster(guarded, cfg.cluster);
  const { url } = guarded;
  await assertAdminIsVault(cfg);
  const chain = await fetchChain(rpcFor(url), cfg);
  const now = BigInt(Math.floor(Date.now() / 1000));
  const payload = (title: string, multisig = cfg.squads.multisig, vaultIndex = cfg.squads.vaultIndex, vault = cfg.admin) => ({
    title,
    cluster: cfg.cluster,
    multisig,
    vaultIndex,
    vault,
  });

  if (args['propose-admin'] === true) {
    const next = nextAdmin(cfg);
    if (chain.protocol.pendingAdmin === next && now <= chain.protocol.pendingAdminExpiresAt) {
      throw new Error(`${next} is already proposed; accept_admin opens at ${iso(chain.protocol.pendingAdminReadyAt)}`);
    }
    const ix = await composeProposeAdmin(cfg, next, createNoopSigner(cfg.admin), chain.protocol.reserveCount);
    console.log(`propose_admin(${next}): accept_admin opens 24 h after execution and closes 72 h later`);
    writePayload(req(args, 'out'), toPayload(payload(`MUTAV: propose_admin ${next}`), [ix]));
    return;
  }
  if (args['accept-admin'] === true) {
    const next = nextAdmin(cfg);
    const multisig = address(req(args, 'multisig'));
    const vaultIndex = parseVaultIndex(opt(args, 'vault-index'));
    const vault = await squadsVaultAddress(multisig, vaultIndex);
    if (vault !== next) throw new Error(`vault ${vaultIndex} of ${multisig} is ${vault}, not nextAdmin ${next}`);
    const refused = acceptAdminRefusal(chain.protocol, next, now);
    if (refused) throw new Error(`refused: ${refused}`);
    const ix = await composeAcceptAdmin(cfg, createNoopSigner(next), chain.protocol.reserveCount);
    writePayload(req(args, 'out'), toPayload(payload(`MUTAV: accept_admin by ${next}`, multisig, vaultIndex, vault), [ix]));
    return;
  }

  const { instructions: roleIxs, cancelled } = await composeRoleChanges(cfg, chain, createNoopSigner(cfg.admin), now, {
    cancelAdmin: args['cancel-admin'] === true,
  });
  const guardianIxs = await composeSetGuardians(cfg, chain.protocol, createNoopSigner(cfg.admin));
  // Removing or replacing a set guardian is proposed with the config delay (audit #5 NEW-P2-1).
  if (guardianIxs.length) console.log(`guardians to [${(cfg.guardians ?? []).join(', ')}]: fills at once, removals and replacements after config_delay_secs`);
  const ixs = [...roleIxs, ...guardianIxs];
  if (ixs.length === 0) {
    console.log('roles already match the config; nothing to propose');
    return;
  }
  for (const c of cancelled) console.log(`cancel: the pending ${c} handover is cancelled in this proposal`);
  writePayload(req(args, 'out'), toPayload(payload(rolesTitle(cfg, cancelled, guardianIxs.length > 0)), ixs));
}

function nextAdmin(cfg: DeployConfig) {
  if (!cfg.nextAdmin) throw new Error('the config names no nextAdmin');
  return cfg.nextAdmin;
}

/** The proposal title names every role whose pending handover it cancels. */
export function rolesTitle(cfg: { operator: string; pauser: string }, cancelled: readonly RoleCancel[], guardians = false): string {
  const cancels = cancelled.length ? `; cancel_pending: ${cancelled.join(', ')}` : '';
  return `MUTAV: roles to the config (operator ${cfg.operator}, pauser ${cfg.pauser}${cancels}${guardians ? '; set_guardians' : ''})`;
}

if (import.meta.main) await main(parseArgs());
