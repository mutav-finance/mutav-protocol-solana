/**
 * The init sequence of the layout pass (plan §7.2), one unsigned Squads
 * proposal per step:
 *
 *   bun scripts/devnet/init.ts --config <deploy.json> --url <rpc> [--confirm-cluster devnet] \
 *     --step protocol|product|reserve|promote --out <proposal.json>
 *
 * - `protocol`: `initialize_protocol`, for the UPGRADE multisig. It must be
 *   signed by the program's upgrade authority, which deploy.ts hands to the
 *   upgrade multisig's vault (`upgradeSquads`), so that vault both signs and
 *   pays (fund it with ~0.05 SOL first). It names the admin multisig's vault
 *   (`squads`) as `ProtocolConfig.admin`, the pauser, the fee take, the
 *   coverage floor, the cover-adjust ceiling and the rent collector.
 * - `product`: `create_product(1, 1)` (plan D10), admin. Run it again once
 *   `config_delay_secs` has passed since the creation for `activate_product`
 *   (audit #5 NEW-P2-2: guardians may retire the draft meanwhile).
 * - `reserve`: `init_reserve(reserveIndex)` in its sandbox, with the sandbox
 *   caps (plan D6), then `set_reserve_config` of the new-cover budget
 *   (ADR 0038 d2), admin. The admin vault pays the rent (~0.1 SOL).
 * - `promote`: `promote_reserve`, admin, only once roles.ts has set the
 *   guardians and allowlist.ts the allowlist root: it re-runs the sandbox
 *   verify (postDeployChecks with the file's guardians, allowlist root and
 *   roles, no pending change, and the config compared with the sandbox
 *   caps) and refuses on any failure (audit #5 S-R4-5: roles before
 *   promote, so no promoted reserve waits with only the pauser to veto).
 *   Then caps.ts raises the caps to the file.
 *
 * Reads the chain first and refuses a step out of order. Signs nothing.
 */
import { createNoopSigner, fetchEncodedAccount, type Address, type Instruction } from '@solana/kit';
import { buildAllowlist, fetchMaybeProduct, fetchMaybeProtocolConfig, fetchMaybeReserveConfig, productPda, protocolPda, reservePda } from '../../clients/js/src';
import { assertConfigCluster, guardCluster, opt, parseArgs, req, type Args } from './lib/cli';
import {
  composeActivateProduct,
  composeCreateProduct,
  composeInitializeProtocol,
  composeInitReserve,
  composePromoteReserve,
  composeSetNewCoverBudget,
  programDataAddress,
  productV1,
  sandboxCaps,
} from './lib/compose';
import { compareConfig } from './lib/compare';
import { loadConfig, type DeployConfig } from './lib/config';
import { SQUADS_INIT_RESERVE_COMPUTE_UNIT_LIMIT } from './lib/compute';
import { checkDestinationKey, checkReserveMint, postDeployChecks, programDataUpgradeAuthority, RESERVE_SANDBOX } from './lib/checks';
import { toPayload, writePayload } from './lib/proposal';
import { accountData, accountInfo, fetchChain, rpcFor, type ReadRpc } from './lib/rpc';
import { squadsVaultAddress } from './lib/squads';

export async function assertAdminIsVault(cfg: DeployConfig) {
  const vault = await squadsVaultAddress(cfg.squads.multisig, cfg.squads.vaultIndex);
  if (vault !== cfg.admin) throw new Error(`admin ${cfg.admin} is not the vault ${vault} of multisig ${cfg.squads.multisig}`);
}

export async function assertUpgradeAuthorityIsVault(cfg: DeployConfig): Promise<Address> {
  const vault = await squadsVaultAddress(cfg.upgradeSquads.multisig, cfg.upgradeSquads.vaultIndex);
  if (vault !== cfg.upgradeAuthority) {
    throw new Error(`upgradeAuthority ${cfg.upgradeAuthority} is not the vault ${vault} of upgrade multisig ${cfg.upgradeSquads.multisig}`);
  }
  return vault;
}

export const INIT_STEPS = ['protocol', 'product', 'reserve', 'promote'] as const;
export type InitStep = (typeof INIT_STEPS)[number];

/** The step's instructions after its order checks against the chain; throws when out of order. */
export async function composeStep(rpc: ReadRpc, cfg: DeployConfig, step: InitStep): Promise<{ title: string; ixs: Instruction[]; executeComputeUnitLimit?: number }> {
  const o = { programAddress: cfg.programId };
  const protocol = await fetchMaybeProtocolConfig(rpc, await protocolPda(o));
  if (step === 'protocol') {
    if (protocol.exists) throw new Error(`ProtocolConfig ${protocol.address} already exists`);
    const pd = await accountData(rpc, await programDataAddress(cfg.programId));
    if (!pd) throw new Error(`program ${cfg.programId} is not deployed`);
    const ua = programDataUpgradeAuthority(pd);
    if (ua !== cfg.upgradeAuthority) throw new Error(`upgrade authority is ${ua}, expected ${cfg.upgradeAuthority}; run deploy.ts first`);
    const rc = checkDestinationKey('rentCollector', cfg.rentCollector, await accountInfo(rpc, cfg.rentCollector), cfg.programId);
    if (rc.length) throw new Error(`refusing to initialize the protocol:\n  ${rc.join('\n  ')}`);
    const vault = createNoopSigner(cfg.upgradeAuthority);
    return { title: 'MUTAV: initialize_protocol', ixs: [await composeInitializeProtocol(cfg, { upgradeAuthority: vault, payer: vault })] };
  }
  if (!protocol.exists) throw new Error('ProtocolConfig not found: run --step protocol first');
  if (protocol.data.admin !== cfg.admin) throw new Error(`the protocol admin is ${protocol.data.admin}, the config says ${cfg.admin}`);
  const admin = createNoopSigner(cfg.admin);
  const args = productV1();
  const product = await fetchMaybeProduct(rpc, await productPda(args.productId, args.version, o));
  if (step === 'product') {
    if (!product.exists) return { title: `MUTAV: create_product(${args.productId}, ${args.version})`, ixs: await composeCreateProduct(cfg, admin, args) };
    // ProductStatus DRAFT = 0: activation waits the config delay from creation (audit #5 NEW-P2-2).
    if (product.data.status !== 0) throw new Error(`product ${args.productId} v${args.version} is not a draft (${product.address})`);
    const readyAt = product.data.createdAt + protocol.data.configDelaySecs;
    return { title: `MUTAV: activate_product(${args.productId}, ${args.version}) (valid from ${new Date(Number(readyAt) * 1000).toISOString()})`, ixs: await composeActivateProduct(cfg, admin, args.productId, args.version) };
  }
  const reserve = await fetchMaybeReserveConfig(rpc, await reservePda(cfg.reserveIndex, o));
  if (step === 'reserve') {
    // ProductStatus ACTIVE = 1. Checked here only: an existing reserve already passed it.
    if (!product.exists || product.data.status !== 1) throw new Error(`product ${args.productId} v${args.version} is not active: run --step product first`);
    if (reserve.exists) throw new Error(`reserve ${cfg.reserveIndex} already exists (${reserve.address})`);
    if (protocol.data.reserveCount !== cfg.reserveIndex) {
      throw new Error(`the next reserve index is ${protocol.data.reserveCount}, the config says ${cfg.reserveIndex}`);
    }
    const mintFailures = checkReserveMint(await accountInfo(rpc, cfg.reserveMint), cfg);
    if (mintFailures.length) throw new Error(`refusing to init the reserve:\n  ${mintFailures.join('\n  ')}`);
    return {
      title: `MUTAV: init_reserve(${cfg.reserveIndex}) for ${cfg.reserveMint} (sandbox)`,
      ixs: [await composeInitReserve(cfg, admin), ...(await composeSetNewCoverBudget(cfg, admin))],
      executeComputeUnitLimit: SQUADS_INIT_RESERVE_COMPUTE_UNIT_LIMIT,
    };
  }
  if (!reserve.exists) throw new Error(`reserve ${cfg.reserveIndex} not found: run --step reserve first`);
  if ((reserve.data.statusFlags & RESERVE_SANDBOX) === 0) throw new Error(`reserve ${cfg.reserveIndex} is already out of its sandbox`);
  const failures = await promoteFailures(rpc, cfg);
  if (failures.length) throw new Error(`refusing to promote (set the roles with roles.ts and the root with allowlist.ts first):\n  ${failures.join('\n  ')}`);
  return { title: `MUTAV: promote_reserve(${cfg.reserveIndex})`, ixs: [await composePromoteReserve(cfg, admin)] };
}

/** The sandbox verify, run before `promote_reserve` (audit #5 S-R4-5). */
export async function promoteFailures(rpc: ReadRpc, cfg: DeployConfig): Promise<string[]> {
  const pd = await accountData(rpc, await programDataAddress(cfg.programId));
  if (!pd) return [`program ${cfg.programId} is not deployed`];
  const chain = await fetchChain(rpc, cfg);
  return [
    ...postDeployChecks(pd, chain, {
      upgradeAuthority: cfg.upgradeAuthority,
      admin: cfg.admin,
      operator: cfg.operator,
      pauser: cfg.pauser,
      allowlistRoot: (await buildAllowlist(cfg.allowlist)).root,
      guardians: cfg.guardians ?? [],
      sandboxed: true,
      cluster: cfg.cluster,
    }),
    ...compareConfig(chain, { ...cfg, caps: { ...cfg.caps, ...sandboxCaps(cfg) } }),
  ];
}

export async function main(args: Args) {
  const cfg = loadConfig(req(args, 'config'));
  const step = req(args, 'step') as InitStep;
  if (!INIT_STEPS.includes(step)) throw new Error(`--step must be one of ${INIT_STEPS.join(', ')}`);
  const guarded = await guardCluster(opt(args, 'url'), opt(args, 'confirm-cluster'));
  assertConfigCluster(guarded, cfg.cluster);
  await assertAdminIsVault(cfg);
  const upgradeVault = await assertUpgradeAuthorityIsVault(cfg);
  const rpc = rpcFor(guarded.url);
  if (!(await fetchEncodedAccount(rpc, cfg.programId)).exists) throw new Error(`program ${cfg.programId} is not deployed at ${guarded.url}`);
  const { title, ixs, executeComputeUnitLimit } = await composeStep(rpc, cfg, step);
  const [multisig, vaultIndex, vault] =
    step === 'protocol'
      ? [cfg.upgradeSquads.multisig, cfg.upgradeSquads.vaultIndex, upgradeVault]
      : [cfg.squads.multisig, cfg.squads.vaultIndex, cfg.admin];
  writePayload(req(args, 'out'), toPayload({ title, cluster: cfg.cluster, multisig, vaultIndex, vault, executeComputeUnitLimit }, ixs));
}

if (import.meta.main) await main(parseArgs());
