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
 * Each proposed key then signs its accept itself: the pauser within 72 hours,
 * the operator only after `config_delay_secs`, then within 72 hours (ADR 0040).
 *
 *   bun scripts/devnet/roles.ts --config <deploy.json> --url <rpc> [--confirm-cluster devnet] [--cancel-admin] --out <proposal.json>
 *
 * The admin handover (ADR 0034 §7; the delay is 24 h in the default build and
 * 60 s in the short-delays build devnet runs), with `nextAdmin` in the config:
 *
 *   … roles.ts … --propose-admin --out <proposal.json>     # propose_admin(nextAdmin), current admin multisig
 *   … roles.ts … --accept-admin --multisig <new admin multisig> [--vault-index 0] --out <proposal.json>
 *
 * `--accept-admin` refuses before `ready_at` (that delay after the propose)
 * and after the 72 h window; the proposal is for the multisig whose vault is
 * `nextAdmin`. Signs nothing.
 */
import { address, createNoopSigner, type Instruction } from '@solana/kit';
import { fetchMaybePendingConfigChange, identifyMutavInstruction, MutavInstruction, pendingConfigPda, protocolPda } from '../../clients/js/src';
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
    const ix = await composeProposeAdmin(cfg, next, createNoopSigner(cfg.admin));
    console.log(`propose_admin(${next}): accept_admin opens once the admin handover delay has passed since execution and closes 72 h later`);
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
    const ix = await composeAcceptAdmin(cfg, createNoopSigner(next));
    writePayload(req(args, 'out'), toPayload(payload(`MUTAV: accept_admin by ${next}`, multisig, vaultIndex, vault), [ix]));
    return;
  }

  const { instructions: roleIxs, cancelled } = await composeRoleChanges(cfg, chain, createNoopSigner(cfg.admin), now, {
    cancelAdmin: args['cancel-admin'] === true,
  });
  const guardianIxs = await composeSetGuardians(cfg, chain.protocol, createNoopSigner(cfg.admin));
  // Removing or replacing a set guardian is proposed with the config delay (audit #5 NEW-P2-1).
  if (guardianIxs.length) console.log(`guardians to [${(cfg.guardians ?? []).join(', ')}]: fills at once, removals and replacements after config_delay_secs`);
  const o = { programAddress: cfg.programId };
  const pending = await fetchMaybePendingConfigChange(rpcFor(url), await pendingConfigPda(await protocolPda(o), o));
  const ixs = oneConfigChange([...roleIxs, ...guardianIxs], pending.exists ? pending.data : null);
  if (ixs.length === 0) {
    console.log('roles already match the config; nothing to propose');
    return;
  }
  for (const c of cancelled) console.log(`cancel: the pending ${c} handover is cancelled in this proposal`);
  writePayload(req(args, 'out'), toPayload(payload(rolesTitle(cfg, cancelled, guardianIxs.length > 0)), ixs));
}

/**
 * At most one `propose_config_change` per proposal (audit #5 R5T-5): two
 * would both init `["pending_config", protocol]` and the proposal would fail
 * after the vote. The first is kept (the pauser revocation before guardian
 * changes); run the script again once it activates. Refused while a protocol
 * change is already pending.
 */
export function oneConfigChange(ixs: Instruction[], pending: { readyAt: bigint; expiresAt: bigint } | null): Instruction[] {
  const isPropose = (ix: Instruction) => !!ix.data && identifyMutavInstruction(ix.data) === MutavInstruction.ProposeConfigChange;
  const proposes = ixs.filter(isPropose);
  if (proposes.length === 0) return ixs;
  if (pending) {
    throw new Error(`a protocol config change is already pending (ready_at ${iso(pending.readyAt)}, expires ${iso(pending.expiresAt)}): activate or cancel it first, then run again`);
  }
  if (proposes.length > 1) console.log(`${proposes.length - 1} more config change(s) wait: one per proposal (a vetoer change stands alone); run again once this one activates`);
  return ixs.filter((ix) => !isPropose(ix) || ix === proposes[0]);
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
